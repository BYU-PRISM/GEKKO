param p1 := 40;
var v1 >= 1 <= 5 := 1;
var v2 >= 1 <= 5 := 5;
var v3 >= 1 <= 5 := 5;
var v4 >= 1 <= 5 := 1;
subject to constraint1: ((((((v1)*(v2)))*(v3)))*(v4))>=25;
subject to constraint2: p1=(((((v1)^(2))+((v2)^(2)))+((v3)^(2)))+((v4)^(2)));
minimize objective3:(((((v1)*(v4)))*(((v1+v2)+v3)))+v3);
